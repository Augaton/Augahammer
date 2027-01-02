[Documentation](../README.md) > Référence > Serveur MCP | [English](../../en/reference/mcp-server.md) | [Русский](../../ru/reference/mcp-server.md)

# Serveur MCP

Hammer Pro intègre un serveur MCP. MCP (Model Context Protocol) est la façon dont les applications d'IA comme Claude Code, Claude Desktop, Codex et Gemini CLI utilisent des outils : grâce à lui, un assistant IA peut lire la map ouverte dans Hammer Pro, la modifier, la vérifier, la compiler et faire des captures des vues pour contrôler son propre travail. Cette page couvre l'installation et la sécurité. La liste complète des outils avec leurs arguments est la [référence des outils MCP](../../MCP.md), disponible en anglais uniquement.

## Fonctionnement

```text
Application d'IA (Claude, Codex, Gemini)
    | lance "hammerpro.exe --mcp" et parle MCP sur son stdin et son stdout
hammerpro --mcp                     le pont : aucune fenêtre
    | 127.0.0.1, port aléatoire, jeton secret
Fenêtre Hammer Pro avec MCP actif   exécute les outils sur la map qu'elle affiche
```

- Chaque fenêtre Hammer Pro a **son propre serveur, inactif par défaut**.
- Une fois installée, l'application d'IA lance elle-même `hammerpro.exe --mcp`. Ce processus n'ouvre aucune fenêtre : il transmet les appels d'outils à une fenêtre Hammer Pro dont le serveur est actif.
- Quand aucune fenêtre n'a MCP actif, l'IA voit quand même les outils, et chaque outil répond qu'il faut ouvrir Hammer Pro et activer MCP.
- Les appels d'outils s'exécutent sur le fil de l'éditeur, entre deux images, comme un de vos clics. Le pont attend une réponse jusqu'à 150 secondes.
- Le pont parle les versions 2026-07-28, 2025-11-25, 2025-06-18, 2025-03-26 et 2024-11-05 du protocole MCP (JSON-RPC 2.0 sur stdio).

## La pastille MCP

À l'extrémité droite de la barre du haut, la pastille indique l'état du serveur de cette fenêtre :

| Pastille | Signification |
|---|---|
| **MCP inactif** | Le serveur de cette fenêtre est coupé. Rien n'écoute. |
| **MCP actif · port · clients** | Le serveur tourne, avec son port local et le nombre d'applications d'IA connectées (**1 client**, **2 clients**...). |

- **Cliquez sur la pastille** pour activer ou désactiver le serveur. Son info-bulle indique aussi le dernier outil appelé et le nombre d'appels.
- **La petite flèche** à côté de la pastille (ou un clic droit sur la pastille, **Installation dans les applications d'IA, configuration et outils**) ouvre la fenêtre MCP.
- Les mêmes commandes sont dans le menu **Outils** : **Serveur MCP** (actif/inactif), **Installer MCP dans Claude, Codex et Gemini** et **MCP...** (la fenêtre MCP).

Pour que le serveur démarre avec Hammer Pro, cochez **Démarrer le serveur MCP au lancement de Hammer Pro** dans la page **MCP** de la fenêtre Paramètres (**Outils > Options...**, `Ctrl+,`). Désactivé par défaut (paramètre `mcp.start_with_app`). La même page propose un bouton **Activer**/**Désactiver**, **Installation et configuration...** (ouvre la fenêtre MCP) et la liste **Outils proposés aux applications d'IA**.

## La fenêtre MCP (Hammer Pro MCP)

| Section | Contenu |
|---|---|
| **Serveur de cette fenêtre** | L'état (**Inactif**, ou **Actif, port local N, clients**) et un bouton **Activer**/**Désactiver**. |
| **Applications d'IA** | Le bouton **Installer dans Claude, Codex, Gemini**, puis une ligne par application avec son état et les boutons **Installer** (ou **Mettre à jour**), **Vérifier** et **Retirer**. |
| **Configuration manuelle** | Une section repliable avec des extraits prêts à coller qui utilisent le vrai chemin de votre `hammerpro.exe`, chacun avec un bouton **Copier**. |
| **Documentation MCP** | Lien vers la référence complète des outils. |

États d'une ligne d'application : **Pas encore vérifié : cliquez sur Vérifier**, **Pas installé sur cet ordinateur**, **Installé, non configuré**, **Installé et configuré**, **Configuré pour une autre copie de Hammer Pro (...) : cliquez sur Mettre à jour**, ou **Erreur : ...**.

Les programmes des applications (la commande `claude`) ne s'exécutent que lorsque vous cliquez sur **Installer**, **Vérifier** ou **Retirer**. Ouvrir la fenêtre se contente de lire leurs fichiers de configuration.

## Installer dans une application d'IA

1. Activez la pastille (**MCP inactif** devient **MCP actif**).
2. Ouvrez la fenêtre MCP (flèche à côté de la pastille, ou **Outils > Intégrations > MCP...**).
3. Cliquez sur **Installer dans Claude, Codex, Gemini**. Hammer Pro s'ajoute à chaque application trouvée sur cet ordinateur, dans cet ordre : Claude Code, Claude Desktop, Codex, Gemini CLI, puis vérifie chacune. Vous pouvez aussi installer une seule application avec son propre bouton **Installer**.
4. Redémarrez l'application d'IA (ou ouvrez une nouvelle session) pour qu'elle voie le nouveau serveur.

Ce que modifie chaque installation :

| Application | Ce qui est modifié |
|---|---|
| Claude Code | Lance `claude mcp add --scope user hammer-pro -- "<hammerpro.exe>" --mcp`, vérifié avec `claude mcp get hammer-pro`. `~/.claude.json` n'est jamais modifié directement. |
| Claude Desktop | `mcpServers` de `%APPDATA%\Claude\claude_desktop_config.json` (ou de la copie Microsoft Store sous `%LOCALAPPDATA%\Packages\Claude_*`). |
| Codex | `[mcp_servers.hammer-pro]` de `~/.codex/config.toml` (ou de `%CODEX_HOME%`). |
| Gemini CLI | `mcpServers` de `~/.gemini/settings.json`. |

Avant la première modification, chaque fichier est copié en `<fichier>.hammerpro.bak`. Les fichiers sont écrits via un fichier temporaire, tout le reste de leur contenu est conservé (autres serveurs, commentaires du fichier TOML) et le résultat est relu pour vérification. Un fichier JSON contenant des commentaires n'est pas touché : ajoutez l'entrée à la main.

Vous avez déplacé Hammer Pro dans un autre dossier ? Ouvrez la fenêtre MCP : les applications affichent **Configuré pour une autre copie de Hammer Pro**. Cliquez sur **Mettre à jour** (ou sur **Installer dans Claude, Codex, Gemini**).

## Configuration manuelle

Si vous préférez, ou si l'installation automatique ne peut pas modifier un fichier, ajoutez le serveur vous-même (la fenêtre MCP affiche ces extraits avec votre vrai chemin) :

Claude Code :

```bash
claude mcp add --scope user hammer-pro -- "C:\Program Files\Hammer Pro\hammerpro.exe" --mcp
```

Claude Desktop (`claude_desktop_config.json`) et Gemini CLI (`~/.gemini/settings.json`) :

```json
{
  "mcpServers": {
    "hammer-pro": {
      "command": "C:\\Program Files\\Hammer Pro\\hammerpro.exe",
      "args": ["--mcp"]
    }
  }
}
```

Codex (`~/.codex/config.toml`) :

```toml
[mcp_servers.hammer-pro]
command = 'C:\Program Files\Hammer Pro\hammerpro.exe'
args = ["--mcp"]
```

Toute autre application MCP : un serveur stdio avec la commande `hammerpro.exe` et l'argument `--mcp`.

## Sécurité

- **Inactif par défaut**, fenêtre par fenêtre. Rien n'écoute tant que vous n'activez pas la pastille.
- **Local uniquement** : le serveur écoute sur `127.0.0.1`, jamais sur le réseau, et refuse toute connexion qui ne vient pas de cet ordinateur.
- **Jeton secret** : chaque fois qu'un serveur démarre, il génère un jeton aléatoire de 32 octets. Chaque connexion doit l'envoyer en premier, sinon elle est fermée. Le jeton n'est écrit que dans la fiche d'instance de la fenêtre, `%LOCALAPPDATA%\HammerPro\mcp\instances\<pid>.json`, dans votre propre profil (sous Linux, un fichier que vous seul pouvez lire). La fiche est supprimée quand le serveur s'arrête ou que Hammer Pro se ferme ; les fiches des fenêtres plantées sont ignorées puis nettoyées.
- **Limites** : messages de 8 Mo au maximum, 8 connexions simultanées par fenêtre, un délai maximal sur chaque appel d'outil.
- **Fenêtre cachée** : une application d'IA continue de travailler quand la fenêtre de Hammer Pro est réduite ou entièrement derrière une autre. Les outils de la map, images de la map comprises, répondent comme d'habitude ; ceux qui cliquent, tapent ou photographient la fenêtre elle-même indiquent qu'il faut la ramener au premier plan.
- **Aucun coût au repos** : le fil du serveur dort jusqu'à l'arrivée d'une connexion (sans interrogation périodique) ; une fenêtre avec MCP actif et aucune IA connectée ne consomme pas de processeur. Un long appel d'outil qui tourne en arrière-plan (import par lot, conversion de texture) réveille la fenêtre quand il se termine au lieu de la faire redessiner pendant ce temps.
- **Chemins de fichiers** : un outil qui prend un fichier ou un dossier refuse les chemins réseau (UNC, `\\serveur\partage`) et les chemins de périphérique (`\\?\`, `\\.\`, `CON`, `NUL`, `COM1`...), pour qu'un chemin glissé dans une consigne ne puisse pas faire envoyer vos identifiants Windows à un autre ordinateur. Les chemins relatifs restent dans leur dossier (pas de `..`), et les outils qui écrivent à côté de la map (graphes de shader, textures, images, sons, tables de couleurs) n'acceptent que le dossier de la map et les dossiers de textures personnalisés.
- **Aucun programme sans votre demande, aucun fichier arbitraire** : les outils ne lancent aucune commande d'eux-mêmes. Les maps ne sont ouvertes et enregistrées qu'en `.vmf` ; écraser un autre fichier existant exige un `overwrite` explicite. Le jeu n'est lancé que si l'IA le demande explicitement. Les compilations utilisent le compilateur choisi pour le jeu (celui de Hammer Pro par défaut) ; créer ou changer un compilateur qui lance d'autres programmes (`create_compiler`, `set_compiler` avec des étapes) exige `confirm: true`. Voir [Choisir un compilateur](../compiler/compilers.md).
- **Confirmation** : `run_action` lance n'importe quelle commande des menus, sauf quelques-unes qui exigent `confirm: true`, que l'IA ne transmet que si vous avez demandé exactement cela : Quitter, désactiver MCP, installer MCP dans d'autres applications, publier, lancer le jeu ou lui parler, compiler avec le jeu, éditer une instance dans une autre fenêtre, ouvrir le navigateur web et les commandes qui affichent une boîte de dialogue de fichier.
- **Paramètres** : `set_setting` ne change jamais les chemins de fichiers, dossiers, programmes, lignes de commande, dossiers de contenu du jeu ni les paramètres MCP : vous les changez dans la fenêtre Paramètres. Ajouter ou retirer un FGD supplémentaire (`.fgd` uniquement) exige `confirm: true`.
- **Autres outils qui exigent `confirm: true`** : `sniffer_start` et les réglages du sniffer qui choisissent un programme, un dossier ou l'autorisation, `send_to_blender` quand il lance Blender, `blender_setup` pour le programme et l'extension, `team_mapping_host` et `team_mapping_join`.
- Les outils d'automatisation de l'interface (`ui_click`, `ui_key`, `ui_type`...) n'agissent que dans la fenêtre Hammer Pro. `ui_key` refuse le raccourci d'une commande qui exige `confirm: true` dans `run_action`. Quand un clic, une touche ou un texte tapé par l'IA actionne un bouton qui quitte la map ou agit en dehors d'elle, Hammer Pro **vous** pose d'abord la question, dans sa propre fenêtre : quitter sans enregistrer, mettre à jour, publier, compiler, lancer le jeu ou lui parler, activer ou installer des serveurs MCP, installer un module, héberger ou rejoindre une session à plusieurs et y laisser entrer quelqu'un. Rien ne se passe tant que vous n'avez pas choisi **Autoriser une fois** ou **Refuser**, et l'IA ne peut pas répondre à votre place : ses clics et ses touches sont refusés tant que la question est ouverte. Cette question ne concerne que la fenêtre. `run_action` avec `confirm: true` ne l'affiche pas : gardez donc la question de votre application d'IA avant `run_edit` si vous ne suivez pas ce qu'elle fait.
- Les exécutions automatisées (`--script`) ne lancent jamais le jeu, confirmation ou non.

## Liste d'outils courte et appels groupés

Chaque caractère lu par une application d'IA compte dans ses limites, et les définitions de tous les outils font environ 170 000 jetons. Le pont ne présente donc que les outils courants, plus trois autres qui donnent accès à tout le reste :

| Outil | Rôle |
|---|---|
| `find_tools` | Cherche les outils par mots (`query`), donne les arguments de ceux à utiliser avec un appel qui marche (`names`), ou liste une catégorie (`category`). Sans argument : les catégories. |
| `run_read` | Lance jusqu'à 50 appels d'un coup, uniquement d'outils qui lisent. Votre application d'IA peut l'autoriser sans demander à chaque fois : il refuse tout outil qui modifie quelque chose. Un outil qui ne modifie la map que sur demande (le `fix` de `check_areaportals`, le `apply` de `optimize_map`) y est accepté pour son seul rapport. |
| `run_edit` | Lance jusqu'à 50 appels de n'importe quel outil d'un coup, dans l'ordre. `each` donne les arguments qui changent d'une fois à l'autre : le même banc à dix endroits est un seul appel, et ses réponses tiennent dans un seul tableau. |

Un appel du groupe peut reprendre la réponse d'un appel précédent (`"$1.id"` est le `id` de la réponse de l'appel 1), et `fields` ne garde que les parties utiles d'une réponse :

```json
{"calls": [
  {"tool": "create_entity", "args": {"classname": "light", "origin": [0, 0, 128]}},
  {"tool": "set_entity_keyvalues", "args": {"id": "$1.id", "set": {"_light": "255 240 200 300"}}},
  {"tool": "get_map_info", "fields": ["stats.entities"]}
]}
```

Un groupe s'arrête à la première erreur et indique combien d'appels n'ont pas été lancés. Chaque modification garde sa propre étape d'annulation.

Un outil refuse un argument faux même s'il n'en a pas l'usage, et `ignored_arguments` dans une réponse nomme les arguments justes qui n'ont rien changé (un espacement donné avec des emplacements exacts, par exemple).

Les réponses sont courtes elles aussi : envoyées une seule fois, sans indentation, longues décimales arrondies, listes d'objets semblables sous la forme d'une ligne de noms (`cols`) et de lignes de valeurs (`rows`). Une réponse de plus de 24 000 caractères est coupée et indique ce qui l'a été ; `max_chars` change cette limite pour un groupe.

Pour une application qui a besoin de la liste complète et des réponses entières, donnez à la variable d'environnement `HAMMERPRO_MCP_TOOLS` la valeur `full` dans sa configuration.

## Construire de belles maps

Une IA connaît beaucoup de choses sur le mapping, mais elle ne voit pas la map et devine les tailles. Six outils lui donnent des yeux, une méthode et un deuxième avis :

| Outil | Ce qu'il fait |
|---|---|
| `mapping_guide` | Des sujets courts, lus au moment utile : l'ordre du travail, les tailles du joueur et des pièces, les matériaux, les valeurs et couleurs de lumière, le détail, les extérieurs, le son, le jeu, l'optimisation, des styles tout prêts, les bâtiments modernes et propres, les cavernes. Il dit aussi quels matériaux et modèles cités manquent dans votre contenu. |
| `browse_assets` | Une image avec beaucoup de matériaux ou de modèles numérotés, avec leur taille : l'IA choisit avec ses yeux, pas d'après un nom. Une flèche montre dans quel sens chaque modèle est tourné, et la réponse donne l'avant des sièges, des écrans et des meubles quand il a pu être trouvé. |
| `build_layout` | Des pièces entières à partir d'un plan : murs, sols et plafonds étanches avec leurs matériaux, portes, fenêtres avec leurs vitres, arches, cadres, plinthes et corniches, sans trou ni chevauchement, en une seule étape d'annulation. Avec un extérieur, les pièces deviennent un bâtiment avec ses façades et son toit, sur un sol et sous le ciel, avec des collines autour de sa cour si on le veut. Une pièce peut aussi devenir une caverne : une roche naturelle pousse depuis ses murs et laisse libres les pièces qui y mènent. |
| `create_surface` | Des matériaux propres et réalistes fabriqués sans aucune image : béton, panneaux muraux, sols en résine, dalles de plafond, tôle antidérapante, métal peint, bandes de danger, dans la couleur voulue, avec relief et reflets. Ils vont dans un dossier de textures personnalisé avec leur graphe de shader, que l'éditeur de shaders ouvre. |
| `create_sign` | Un panneau avec du texte dans n'importe quelle langue, un style, un symbole et une bande, dessiné en texture et accroché au mur. Il fait aussi des écrans qui brillent d'eux-mêmes. |
| `build_object` | Un objet fait de nombreux petits brushes, et ses copies : poutres, cylindres, garde-corps, pylônes en treillis, bureaux, armoires, étagères, vitrines. |
| `build_mechanism` | Ce qui marche dans le jeu : portes coulissantes, ascenseurs à plusieurs étages avec une porte à chaque palier, téléphériques ou trains qui reviennent, boutons muraux. Brushes, boutons, sons et logique arrivent en un seul appel, avec un câblage essayé dans le moteur, et la réponse nomme les solides qui gênent le passage. |
| `hang_lamps` | Les lampes d'une pièce avec leur lumière, en un seul appel : panneaux, tubes, lampes rondes ou murales en rangées régulières, avec la force que demande la hauteur du plafond et une couleur nommée (warm, cool, lab, emergency...). La réponse dit où aucun plafond plat ne permettait de les accrocher. |
| `add_ambience` | Le son d'une pièce ou d'une rue, en un seul appel : une ambiance choisie par son caractère (office, laboratory, machines, cave, street, forest...) parmi les soundscapes que le jeu possède vraiment, posée là où les joueurs l'entendent, et les bruits de ce qui s'y trouve : néons, ventilateurs, machines, eau, feu... La réponse dit quelle part de la pièce l'entend. |
| `look_around` | Une image avec plusieurs vues numérotées de la map, prises là où un joueur peut se tenir, et le plan vu de dessus. L'outil attend les textures et ne montre que ce que le jeu montre : ni icônes, ni sélection. |
| `what_is_at` | Quel objet, face, matériau ou modèle montre un point d'une de ces images, pour corriger ce que l'IA voit sans le chercher. |
| `review_map` | Relit la map comme un mappeur expérimenté : textures dev ou nodraw visibles, textures étirées, endroits sombres ou éclairés partout pareil, lumières sans lampe, props que le compilateur supprimerait, ombres qui ne suivent pas le soleil, props trop grands dans la 3D skybox, murs nus, sols vides, plafonds bas, sons ou reflets manquants... avec les endroits, les ids et quoi faire. |
| `check_playability` | Trouve les endroits où un joueur reste bloqué : il parcourt la map à pied depuis les points d'apparition comme le fait le moteur, appuie sur les boutons rencontrés, et signale les trous sans retour avec leur bord le plus bas, les endroits dont on ne sort que par des sauts qui échouent le plus souvent, avec la chance d'en sortir du premier coup, les portes qui se referment sans bouton à l'intérieur, les ascenseurs que personne ne peut rappeler, les endroits qui restent fermés, les points d'apparition et téléporteurs dans un objet, les marches trop hautes. Avec `points`, il dit si le joueur atteint chaque endroit, et s'il en revient. |

Vous n'avez pas à nommer ces outils : l'IA reçoit la consigne de travailler dans cet ordre. Demandez un lieu avec un usage, une ambiance et une heure (« l'accueil d'un hôpital abandonné, de nuit, une seule lampe au-dessus du comptoir »), puis demandez-lui de regarder et d'améliorer encore : chaque passage rend la map meilleure.

## Plusieurs fenêtres

Avec plusieurs fenêtres Hammer Pro, le pont utilise celle avec MCP actif qui a eu le focus en dernier, et la garde tant qu'il tourne. L'IA peut lister les fenêtres avec `list_instances` et en changer avec `use_instance`. Pour fixer une fenêtre dans la configuration d'une application, donnez à la variable d'environnement `HAMMERPRO_INSTANCE` son identifiant de processus.

## Annulation

Chaque modification faite par l'IA est **une étape d'annulation** nommée "MCP :" suivi de ce qui a été fait (par exemple **MCP : application de matériau**), visible dans le menu **Édition** et l'historique d'annulation. `Ctrl+Z` l'annule comme n'importe laquelle de vos modifications. L'IA peut aussi annuler et rétablir (`undo`, `redo`, `undo_steps`, `redo_steps`, ou `run_action` avec `undo` et `redo`) et lire l'historique (`get_history`). Dans une session de Team Mapping, ils passent par l'historique partagé de la session exactement comme `Ctrl+Z` et `Ctrl+Y`, une étape par appel, pour que les autres participants voient le changement.

## Catégories d'outils

| Catégorie | Ce que couvrent les outils |
|---|---|
| Help | `get_capabilities` : tous les outils par catégorie avec un exemple d'appel. L'IA commence par là. |
| Map | `get_map_info` : fichier, modifications non enregistrées, compteurs, limites, sélection, étapes d'annulation, état du contenu et de la compilation. |
| Files | Ouvrir un `.vmf`, enregistrer la map. |
| Brushes and objects | Lister les solides, créer des brushes (bloc, coin, cylindre, pointe, sphère, arche, tore, escalier, colimaçon, rampe, pilier, encadrement de porte), appliquer des matériaux, déplacer, tourner, supprimer. |
| Entities | Lister, lire, créer des entités et régler leurs keyvalues. |
| Selection | Lire, changer et vider la sélection. |
| History | Annuler et rétablir. |
| Clipboard | Lire le texte VMF d'objets et coller du texte VMF. |
| Assets | Chercher matériaux, modèles, sons et particules, infos et aperçus de matériaux et de modèles, édition de VMT, import d'images, calques UV et alignement de textures. |
| Éditeur de shaders | L'éditeur d'images à nœuds : listes de nœuds et de préréglages, création, lecture, modification, vérification, rendu et écriture de graphes `.hpshader` en fichiers VTF et VMT, et ouverture de la fenêtre de l'éditeur. Voir [Éditeur de shaders](../features/shader-editor.md). |
| Map health | Vérifier les problèmes, les corriger, limites du moteur, statistiques de la map, faces cachées. |
| Optimisation | `optimize_map`, `analyze_visibility`, `suggest_func_detail`, `suggest_hint_brushes`, `show_visleaves`, `check_areaportals`, `suggest_areaportals`, `audit_lights` : visleaves, PVS, func_detail, hints, areaportals et cohérence des lumières, avec corrections. Voir [Optimiser une map](../guides/optimizing-a-map.md). |
| func_detail | `make_func_detail`, `select_detail_candidates` : transformer des brushes en func_detail avec la vérification d'étanchéité, sélectionner les candidats. Voir [func_detail](../features/func-detail.md). |
| Compile | Compiler avec un préréglage et suivre la progression. |
| Views | Caméra, captures d'une vue, disposition des quadrants, modes de rendu 3D, vue joueur, zoom et déplacement 2D. |
| Actions | Lister et lancer toutes les commandes des menus et raccourcis. |
| Settings | Lire et changer les paramètres et les raccourcis clavier. |
| Ui automation | Capture d'une fenêtre, description de l'interface, souris et clavier dans la fenêtre. |
| Windows | Lister les fenêtres Hammer Pro et en choisir une. |
| Editing | Dupliquer, copies en série, transformer, redimensionner, retourner, aligner sur la grille, aligner, découper, carve, contours de face creusés ou extrudés, biseaux d'arêtes (arrondis, chanfreins, gorges, remplissages de coins intérieurs), creuser, fusionner, édition de sommets, primitives, pièces, escaliers, hint et nodraw, lier à une entité, textures des faces (justifier, ajuster, envelopper), remplacement de matériaux. |
| Groups and visibility | Sélection par classe, nom, matériau ou boîte, groupes, visgroups, masquer et isoler, cordons, couleurs d'affichage. |
| Grids | Modes de grille, grilles personnalisées (créer, modifier, supprimer, attacher). |
| Displacements | Créer, détruire, peindre, traits de sculpture, bruit, échelle, alpha, drapeaux, tags, subdiviser, coudre. |
| Instances and prefabs | func_instance, paramètres d'instance, fusion, prefabs, sprinkle, lancers de rayons. |
| Entities and io | Classes d'entités, keyvalues, spawnflags, sorties, graphe d'I/O, rechercher et remplacer du texte, rapport d'entités, targetnames. |
| Compile and play | Toutes les options de compilation, log et statistiques de compilation, historique, fuites, pointfiles, portails, aperçu de l'éclairage précalculé, lancement du jeu. |
| Content and release | Rapport de dépendances, Construire et enregistrer en contenu, checklist, publication sur le Workshop, collecte des ressources de la map, fichiers inutilisés. |
| Documents | Onglets des maps ouvertes, nouvelle map, maps récentes, import et export, Décompilateur de BSP, nav mesh, propriétés de la map. |
| BSP Sniffer | Lancer, annuler et suivre une opération du [BSP Sniffer](../features/bsp-sniffer.md) (statut, journal, rapport) et lire ou changer chaque réglage. Demande le réglage `authorized`, que seul l'utilisateur doit activer. |
| History and clipboard | Historique d'annulation, plusieurs étapes d'annulation ou de rétablissement, copier, couper, coller, collage spécial. |
| Overlays and decals | Lister et créer des overlays et des décals. |
| Paths | Chaînes d'entités de chemin. |
| Routes | Créer, lire, lister, modifier, supprimer et couper des [routes](../features/road-tool.md), et relier l'extrémité d'une route au côté d'une autre avec des évasements. |
| Skybox | Sky cameras, aperçu, interrupteur de skybox. |
| Entity definitions | Infos FGD, ajouter, retirer, recharger, valider des fichiers FGD. |
| Games | Lister les jeux pris en charge, lire et changer le jeu de la map. |
| Diagnostics | Les rapports de plantage du dossier crash (liste et lecture de l'un d'eux) et les dernières lignes du journal de Hammer Pro. Voir [Plantages et journaux](../troubleshooting/crashes-and-logs.md). |
| Tool options | Lire et changer les options des outils d'édition. |
| Vues et plans | `look_around`, `what_is_at`, `browse_assets`, `review_map`, `check_playability`, `build_layout`, `create_surface`, `create_sign`, `build_object`, `build_mechanism`, `hang_lamps`, `add_ambience`, `mapping_guide` : voir [Construire de belles maps](#construire-de-belles-maps). |
| Placement | Forme exacte de tout objet ou modèle mesurée sur le vrai maillage (`get_object_shape`), dessins cotés (`render_shape`), pose sur, contre ou à côté de n'importe quoi avec un vrai contact (`place_object`, `drop_to_surface`), orientation d'une chaise ou d'un écran du côté où il doit regarder (`look_yaw` dans `place_object`), vérification de la pose (`check_placement`) et recherche des objets flottants ou enfoncés (`find_floating_objects`). Les outils qui créent ou déplacent des props et des brushes ajoutent un `placement_note` à leur résultat quand l'un d'eux finit flottant, enfoncé ou en chevauchement, en nommant la correction (voir [Placement sur les formes réelles](../features/real-shape-placement.md#pour-lia-mcp)). |

Les noms de catégories sont ceux de la référence, en anglais. La liste complète de chaque outil avec sa description et ses arguments se trouve dans [docs/MCP.md](../../MCP.md) (en anglais uniquement).

## Pages liées

- [Utiliser Hammer Pro avec un assistant IA](../guides/mcp-with-ai-assistant.md)
- [Référence des outils MCP (anglais)](../../MCP.md)
- [Ligne de commande](command-line.md)
- [Commandes de script](script-commands.md)
- [Référence des paramètres](settings.md)
- [Annulation et historique](../features/undo-history.md)

---
[Retour à l'index de la documentation](../README.md)
