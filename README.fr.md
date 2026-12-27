# Plume

La dictée vocale partout où tu écris, sur Mac et sur Windows. Tu maintiens une touche, tu parles, tu relâches : le texte est
là où est ton curseur, un cinquième de seconde plus tard sur un Mac récent. Tout tourne sur ton ordinateur. Gratuite, open source, sans compte.

*[Read me in English](README.md)*

![La pastille de Plume, avec les mots pendant que tu parles](docs/images/live-words.png)

## Installer

**Mac**, macOS 13 ou plus récent. Dans le Terminal :

```sh
curl -fsSL https://raw.githubusercontent.com/solalgaujard/plume/main/install.sh | sh
```

**Windows** 10 ou 11. Dans PowerShell :

```powershell
irm https://raw.githubusercontent.com/solalgaujard/plume/main/install.ps1 | iex
```

Plume télécharge ensuite son modèle vocal, une seule fois (490 Mo), et demande deux autorisations sur Mac : le micro, et
l'Accessibilité, pour entendre la touche de dictée et coller le texte. Elle se met à jour toute seule. Les mêmes commandes
s'installent par-dessus une ancienne version.

Il y a aussi des installateurs sur la page [Releases](../../releases/latest). Plume est signée, mais pas par Apple ni par
Microsoft, dont les certificats sont payants : sur Mac, il faut alors passer par Réglages Système > Confidentialité et
sécurité > Ouvrir quand même, et sur Windows par « Informations complémentaires » > « Exécuter quand même ». Les commandes
ci-dessus évitent tout ça.

## Ce que fait Plume

- **Écrit dans n'importe quelle app.** Maintiens Fn sur Mac, Ctrl+Windows sur PC. Deux appuis pour garder les mains libres.
- **Montre les mots pendant que tu parles** : tu sais qu'elle t'entend.
- **Reconnaît toute seule 25 langues d'Europe**, dont le français, l'anglais, l'allemand, l'espagnol et l'italien, sans jamais
  traduire l'une dans l'autre. 75 autres langues se choisissent dans les réglages.
- **Écrit tes noms comme il faut.** Un mot dont elle n'est pas sûre, et qui sonne comme un nom de ton dictionnaire, est écrit
  comme tu l'écris. Corrige un nom à la main juste après une dictée : Plume le retient.
- **Nettoie ce que tu as dit.** Les « euh » partent, « à la ligne » va à la ligne, tes raccourcis vocaux deviennent des textes
  entiers. Si tu veux, une IA s'occupe de « demain, non pardon, lundi », ou écrit plus pro dans tes mails.
- **Suit des ordres.** Sélectionne un texte, maintiens la touche avec Ctrl (Maj sur Windows), et dis « traduis ça ».
- **Transcrit n'importe quel fichier audio ou vidéo.** Dépose un message vocal, une réunion ou une vidéo sur la fenêtre.
- **Ne perd jamais une dictée.** L'audio est sur le disque pendant que tu parles. Si la machine s'arrête au milieu, le texte
  t'attend au démarrage suivant.

![L'accueil de Plume](docs/images/home-light.png)

| | Mac | Windows |
|---|---|---|
| Dicter | maintenir **Fn** | maintenir **Ctrl+Windows** |
| Mains libres | deux appuis, puis un pour finir | pareil |
| Donner un ordre | la touche + **Ctrl** | la touche + **Maj** |
| Annuler | **Échap** | **Échap** |
| Recoller la dernière dictée | **Ctrl+Cmd+V** | **Alt+Maj+V** |

## Vitesse et justesse

Sur un Mac M4 Pro, cinq secondes de voix prennent un dixième de seconde. Sur les deux cœurs d'une machine Windows en ligne,
sans carte graphique, douze secondes en prennent un peu plus de deux.

Sur 300 phrases françaises lues par beaucoup de gens (7 633 mots), Plume se trompe sur 5,5 % des mots, contre 6,3 % pour
Whisper large-v3-turbo, six fois plus vite. La méthode et les autres langues sont dans
[docs/benchmarks.md](docs/benchmarks.md) (en anglais).

Le modèle n'est en mémoire qu'autour d'une dictée : le reste du temps, Plume prend environ 200 Mo.

## Vie privée

L'audio ne quitte jamais ton ordinateur. Le texte non plus, sauf si tu actives le nettoyage par IA et que tu choisis Claude,
par ton abonnement [Claude Code](https://claude.com/claude-code) ou une clé API ; un modèle sur ta machine (Ollama, LM
Studio) sait le faire aussi. Plume va sur le réseau pour télécharger son modèle, et une fois par jour pour demander à GitHub
s'il y a une nouvelle version. Son journal contient des durées et des longueurs, jamais ce que tu dis.

La suite (construire Plume, participer, remerciements) est dans la [version anglaise](README.md#build-it).
