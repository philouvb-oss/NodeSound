NodeSound monte le son et la vidéo avec des nœuds. Chaque nœud fait une chose ; des fils transportent le son d'un nœud à l'autre. Ce qui arrive à un nœud Sortie est ce que vous entendez et exportez.

## Un premier projet
- Pour un podcast, suivez Aide > Mon premier épisode : chaque étape a son image.
- Ajoutez un nœud Fichier audio et choisissez un fichier.
- Ajoutez un nœud Sortie.
- Tirez un fil de la broche du fichier à celle de la sortie.
- Appuyez sur la barre d'espace pour écouter.

## Modèles
- Fichier > Nouveau depuis un modèle, ou la liste au milieu d'un éditeur vide, ouvre un projet déjà câblé et réglé : choisissez ses fichiers, écoutez, puis ajustez.
- Podcast à une voix : le bruit est retiré, la voix rendue régulière, et le résultat amené à -16 LUFS. La première Normalisation amène toute prise au même niveau, pour lequel les nœuds suivants sont réglés.
- Voix et musique : la même chose, avec une musique qui baisse sous la voix. Le fichier relié au Ducking par une Normalisation est la musique. Le résultat dure autant que le plus long des deux : raccourcissez la musique avec une Découpe et un Fondu.
- Nettoyer une prise : prenez l'empreinte d'un bruit constant (voir Réduction de bruit) et comparez les deux spectrogrammes.
- Son d'une vidéo : comme pour un podcast, à -14 LUFS, pour le son d'une vidéo.
- Un réglage ne va pas à votre voix ? Désactivez un nœud (touche m) pour entendre ce qu'il fait.

## Ajouter des nœuds
- Faites un clic droit sur une zone vide de l'éditeur et choisissez un nœud.
- Ou placez la souris sur une zone vide et tapez a (minuscule) : tapez quelques lettres du nom, déplacez-vous avec les flèches, validez avec Entrée. Échap ferme la liste.
- Ou passez par le menu Ajouter un nœud.

## Ajouter des fichiers
- Copiez des fichiers dans votre gestionnaire de fichiers, puis faites Ctrl+V sur l'éditeur : chacun devient un nœud Fichier audio ou Vidéo, l'un sous l'autre.
- Ou choisissez Fichier > Ajouter des fichiers, qui en prend plusieurs à la fois.
- Un projet (.nsound) collé seul s'ouvre.
- Sous X11, vous pouvez aussi les faire glisser dans la fenêtre. Sous Wayland, ce n'est pas encore possible.

## Enregistrer sa voix
- Cliquez sur 🎤 dans la barre du bas. Choisissez le micro ; une voix seule se prend en mono.
- Parlez : le niveau doit atteindre les deux repères sans aller dans le rouge.
- Cliquez sur Enregistrer, puis sur Arrêter : la prise devient un nœud Fichier audio au milieu de l'éditeur.
- Les prises sont des fichiers WAV, dans le dossier Enregistrements à côté du projet, ou dans Musique/NodeSound si le projet n'est pas encore enregistré. Supprimer le nœud ne supprime pas le fichier.
- Le fichier s'écrit au fur et à mesure : après un arrêt brutal, vous le retrouverez dans ce dossier.
- Une prise dure au plus six heures en mono, trois en stéréo.

## Enregistrer par-dessus le projet
- Dans la fenêtre d'enregistrement, cochez Écouter le projet pendant l'enregistrement, et portez un casque. L'enregistrement part de la position de lecture ; un passage répété ne l'est pas pendant la prise.
- La prise arrive avec un nœud Décalage qui la met à sa place. Branchez-le, avec le reste, sur un Mélangeur.
- Le son met un moment à arriver au casque et à revenir du micro. NodeSound retire ce que le système annonce, mais beaucoup de casques USB ou sans fil ajoutent un retard caché. Mesurez-le une fois : volume à la moitié, un écouteur contre le micro, puis Mesurer. Il est retenu pour ce micro ; mesurez à nouveau si vous changez de casque.
- Si une voix reste en retard, augmentez le retard à retirer ; si elle est en avance, diminuez-le.

## Copier des nœuds
- Un clic sur un nœud, hors de ses réglages, le sélectionne ; Maj et un clic en ajoutent un autre. Maj et un glissement sur le fond sélectionnent ce qu'ils entourent. Un cadre épais entoure les nœuds sélectionnés, qui se déplacent ensemble. Un clic sur le fond désélectionne tout.
- Ctrl+C copie les nœuds sélectionnés avec leurs réglages et les fils qui les relient, Ctrl+X les coupe, Ctrl+V les colle sous la souris. Ctrl+D les duplique sur place. Suppr les supprime.
- Sans sélection, ces touches agissent sur le nœud sous la souris. Le menu Édition et le clic droit sur un nœud donnent les mêmes choix.
- Les nœuds copiés se collent aussi dans un autre projet ou une autre fenêtre : réglez une voix une fois, puis recopiez sa chaîne pour les autres.

## Désactiver un nœud
- Cochez Désactivé dans le nœud, ou faites un clic droit dessus et choisissez Désactiver, ou placez la souris dessus et tapez m (minuscule). Faites de même pour le réactiver.
- Le son traverse un nœud désactivé sans changer : pratique pour comparer avec et sans un effet. D'un Mélangeur ou d'une Concaténation, seule la première entrée branchée passe.
- Un fichier, une vidéo ou un générateur désactivé ne donne plus rien, et ne prend plus de place dans une Concaténation. Un réglage commandé par un LFO ou une Enveloppe désactivé garde sa valeur.
- Une Sortie désactivée n'est ni entendue ni exportée. Sans Sortie vidéo active, on entend les nœuds Sortie.

## Les fils
- Tirez d'une broche de sortie vers une broche d'entrée. Une entrée reçoit un seul fil : un nouveau remplace l'ancien. Une sortie peut alimenter plusieurs entrées.
- Double-cliquez sur un fil de son pour y placer un Répartiteur, ou lâchez un tel fil sur une zone vide pour le terminer par un Répartiteur : ce point donne un son à plusieurs nœuds. Un clic droit pendant que vous tirez un fil l'abandonne.
- Un clic droit sur une broche la débranche.
- Les ronds verts transportent le son, les carrés orange les contrôles, les triangles violets les images. On ne relie que des broches de même sorte.
- Un fil qui formerait une boucle est refusé.

## Les contrôles
Un LFO ou une Enveloppe fait varier un réglage au cours du temps : le volume d'un Gain ou d'un Oscillateur, la hauteur d'un Oscillateur, la fréquence d'un Filtre ou la position d'un Panoramique.

## Se déplacer
- Faites glisser le fond pour déplacer la vue ; Ctrl et la molette pour zoomer.
- Maj+Ctrl+molette et Maj+molette sur une Forme d'onde, un Spectrogramme ou un Volume perçu : agrandir et parcourir le son.
- Faites glisser un nœud pour le déplacer. Un clic droit dessus donne son aide, le désactive ou le supprime.
- Tapez r (minuscule) sur l'éditeur, ou choisissez Ranger les nœuds dans le menu Édition ou le clic droit, pour aligner tous les nœuds dans le sens du signal et les voir tous. Une longue chaîne se met sur plusieurs lignes. Ctrl+Z les remet en place.
- Le bouton ? d'un nœud ouvre son aide.

## Écouter
La barre d'espace lance et met en pause. La barre du bas arrête, affiche le temps et permet de se déplacer dans le son. Un clic sur une Forme d'onde ou un Spectrogramme y déplace aussi la lecture.

## Répéter un passage
- Tapez i là où le passage commence et o là où il finit, pendant l'écoute ou en pause, puis b ou le bouton 🔁 pour le répéter. Changez les réglages pendant qu'il tourne.
- Ou faites glisser la souris sur la bande au-dessus de la barre de lecture ; ses deux bords se déplacent. Un double-clic l'oublie.
- Sans passage choisi, tout le son se répète.
- Cela ne sert qu'à l'écoute : l'export n'en tient pas compte. Pour répéter un son dans le résultat, utilisez un nœud Boucle.

## Annuler et projets
- Ctrl+Z annule, Ctrl+Maj+Z ou Ctrl+Y rétablit. Un glissement entier compte pour une modification.
- Ctrl+N nouveau projet, Ctrl+O ouvrir, Ctrl+S enregistrer.
- Les modifications pas encore enregistrées sont copiées à part toutes les quelques secondes. Si NodeSound ou l'ordinateur s'arrête brutalement, le démarrage suivant propose de les récupérer.
- Si une autre fenêtre ou un autre programme a modifié le projet entre-temps, par exemple dans un dossier synchronisé, NodeSound demande avant de le remplacer. Pour voir les deux versions, enregistrez la vôtre sous un autre nom.
- Si NodeSound s'arrête à cause d'une erreur, le démarrage suivant en montre le rapport. Aide > Journal d'erreurs montre les dix derniers à tout moment, y compris pour les exports ratés. Rien n'est envoyé : copiez un rapport pour le transmettre. Votre nom est retiré des chemins, pas les noms de vos fichiers.
- Fichier > Ouvrir un projet récent liste les dix derniers projets ouverts ou enregistrés. Un projet grisé a été déplacé ou supprimé, ou son disque n'est pas branché.
- Un projet (.nsound) garde les chemins de vos fichiers, pas les fichiers. Déplacez-les ou copiez-les avec le projet, dans les mêmes dossiers, et il les retrouve.
- S'il manque des fichiers à l'ouverture d'un projet, choisissez un dossier : NodeSound les y cherche par leur nom, sous-dossiers compris. Fichier > Retrouver les fichiers manquants le refait à tout moment.
- Si un autre programme modifie un son ou une vidéo, NodeSound le relit quand vous revenez dans sa fenêtre, et avant un export.
- Fichier > Rassembler le projet copie le projet et tous ses fichiers dans un nouveau dossier, pour l'archiver ou le transmettre. Vous travaillez ensuite dans cette copie ; les originaux restent tels quels.

## Informations et chapitres
- Fichier > Informations et chapitres : un titre, un auteur, un album ou une émission, une année, un genre et un commentaire. Les lecteurs les affichent ; ce qui est vide n'est pas écrit.
- Tapez c là où un chapitre commence, pendant l'écoute ou en pause. Il s'ajoute à la liste, où vous pouvez le nommer, corriger son temps ou le supprimer. Mettez le premier à 0:00 : certains lecteurs l'exigent.
- Les petits drapeaux au-dessus de la barre de lecture montrent les chapitres. Placez la souris dessus pour lire le titre, cliquez pour y aller.
- Les chapitres suivent le temps du résultat : si vous coupez ou ajoutez du son avant eux, déplacez-les.
- MP3, M4A, Ogg, Opus, AIFF et toutes les vidéos gardent les chapitres. WAV et FLAC ne gardent que les informations.
- Image de couverture : choisissez un fichier JPEG ou PNG, carré si possible, de 1400 à 3000 pixels de côté. Tous les fichiers son la gardent sauf WAV ; les vidéos ne l'ont pas. Le projet retient où est l'image, comme pour les sons : déplacez-la avec lui.

## Exporter
- Fichier > Exporter (Ctrl+E) écrit ce que donnent les nœuds Sortie : WAV, FLAC, MP3, Ogg Vorbis, Opus, AAC (.m4a) ou AIFF.
- NodeSound travaille en 48 kHz : exporter en 88,2 ou 96 kHz donne un fichier plus gros, pas meilleur. En 16 bits, un bruit très faible garde propres les sons les plus doux.
- Fichier > Exporter la vidéo (Ctrl+Maj+E) écrit ce que donne la Sortie vidéo, en MP4 ou WebM. Copier l'image sans réencoder est rapide et sans perte, mais la vidéo commence alors sur l'image clé qui précède le début choisi.

## Longs projets

- Un fichier peut durer trois heures en stéréo, six en mono.
- Le son entier est gardé en mémoire. Comptez environ 3 Go de mémoire libre par heure avec le modèle Podcast à une voix, 5 Go avec Voix et musique. S'il n'en reste pas assez, un message le dit : fermez d'autres programmes, ou travaillez en plusieurs parties.
- Un fichier WAV de plus de 4 Go est écrit au format RF64, que d'anciens programmes ne lisent pas ; un fichier AIFF ne peut pas dépasser 4 Go. Le FLAC garde la même qualité et prend moins de place.

## Traiter plusieurs fichiers
- Réglez votre projet sur un fichier, puis choisissez Fichier > Traiter plusieurs fichiers : chaque fichier choisi passe à son tour par le projet et s'exporte sous son propre nom.
- À la place de : le fichier du projet que chacun remplace. Une musique ou un générique lus par d'autres nœuds restent les mêmes. Si plusieurs nœuds lisent ce fichier, tous changent.
- Rien n'est écrasé : si le nom est pris, un numéro s'y ajoute. Un fichier illisible n'arrête pas les autres ; un bilan le dit à la fin.
- Les réglages en secondes, comme une Découpe ou l'empreinte d'une Réduction de bruit, sont les mêmes pour tous les fichiers. Une Normalisation mesure chacun à part.
- La couverture, l'auteur, l'album, l'année, le genre et le commentaire du projet vont dans chaque fichier, avec le nom du fichier comme titre. Les chapitres n'y vont pas.
- La vidéo n'est pas traitée ainsi : seul le son des nœuds Sortie est exporté.

## Apparence
Le menu Thème change les couleurs de l'interface. Système suit le réglage clair ou sombre de votre bureau. Le choix est retenu.

## Mettre NodeSound à jour
- NodeSound ne se connecte jamais à Internet : il ne signale pas les nouvelles versions. Regardez la page des versions du projet sur GitHub.
- Ouvrez l'AppImage de NodeSound avec le programme AppImageUpdate : il ne télécharge que ce qui a changé, et place la nouvelle version à côté de l'ancienne. Ou téléchargez vous-même la nouvelle version.
- Vos projets et vos réglages ne sont pas dans l'AppImage : ils restent.

## Raccourcis
- a : ajouter un nœud sous la souris
- m : désactiver ou réactiver le nœud sous la souris
- l : ajouter un Répartiteur sous la souris, dans le fil qui s'y trouve s'il y en a un
- r : ranger les nœuds
- Ctrl+C, Ctrl+X, Ctrl+V : copier, couper, coller des nœuds
- Ctrl+D : dupliquer les nœuds
- Suppr : supprimer les nœuds
- Espace : lecture ou pause
- i et o : début et fin du passage à répéter
- b : répéter le passage ou non
- c : ajouter un chapitre à la position de lecture
- F1 : cette aide
