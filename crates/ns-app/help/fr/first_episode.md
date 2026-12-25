De la prise de voix au fichier prêt à publier, en sept étapes. Vous pouvez garder cette fenêtre ouverte à côté de votre travail.

## 1. Partir d'un modèle
Un éditeur vide propose des modèles. Cliquez sur Podcast à une voix.
![start]
Chaque boîte est un nœud : elle fait une seule chose. Le son entre à gauche, suit les fils et arrive à la Sortie, à droite. C'est ce que vous entendrez et exporterez.

## 2. Donner sa voix
Dans le nœud Fichier audio, cliquez sur Choisir… et prenez votre enregistrement.
![voice]
Pas encore d'enregistrement ? Cliquez sur 🎤 en bas, puis sur Enregistrer. Parlez, puis cliquez sur Arrêter : votre prise arrive dans un nouveau nœud Fichier audio. Tirez un fil de sa sortie jusqu'à l'entrée de Réduction de bruit : il remplace l'ancien. Supprimez alors le nœud resté vide.

Enregistrez dès maintenant votre projet : Ctrl+S.

## 3. Écouter et régler
La barre d'espace lance et arrête l'écoute. Si un nœud affiche « Calcul… », attendez un instant.
![listen]
- Tapez i au début d'une phrase et o à la fin, puis b : elle se répète pendant que vous réglez.
- La voix semble étouffée ? Baissez la Force de la Réduction de bruit.
- Des fins de mots manquent ? Baissez le Seuil du Noise gate.
- Placez la souris sur un nœud et tapez m : vous entendez le son sans lui. Tapez m de nouveau pour le remettre.

## 4. Couper le début et la fin
Clic droit sur une zone vide, puis Découpe. Tirez un fil de Fichier audio à Découpe, et un autre de Découpe à Réduction de bruit.
![cut]
Indiquez combien de secondes retirer au début et à la fin.

Pour enlever un passage au milieu, reliez le fichier à deux Découpes : l'une garde ce qui précède, l'autre ce qui suit. Reliez-les dans l'ordre à une Concaténation, puis celle-ci à Réduction de bruit.

## 5. Ajouter une musique
Choisissez plutôt le modèle Voix et musique : Fichier > Nouveau depuis un modèle. Le fichier du haut est votre voix, celui du bas la musique.
![music]
Le Ducking baisse la musique dès que vous parlez. Sa Réduction dit de combien. Si la musique dure plus longtemps que la voix, raccourcissez-la avec une Découpe, puis un Fondu.

## 6. Titre, couverture et chapitres
Ouvrez Fichier > Informations et chapitres. Donnez un titre et un auteur, et choisissez une image de couverture carrée.
![chapters]
Pour les chapitres, écoutez votre épisode et tapez c là où chacun commence. Nommez-les ensuite dans la liste. Mettez le premier à 0:00.

## 7. Exporter
Tapez Ctrl+E. Prenez le format mp3 : il se lit partout, et garde la couverture et les chapitres. En stéréo, 128 kbit/s suffisent pour une voix.
![export]
Cliquez sur Exporter…, choisissez un nom, et votre épisode est prêt.

## Et ensuite ?
- Le bouton ? d'un nœud explique tous ses réglages.
- Pour l'épisode suivant, ouvrez ce projet, enregistrez-le sous un autre nom et changez de fichier : vos réglages restent.
- L'Aide générale décrit le reste.
