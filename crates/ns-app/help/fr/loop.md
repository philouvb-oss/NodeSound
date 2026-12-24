Répète un son.

## Entrées et sorties
- entrée : le son.
- sortie : le son, plusieurs fois de suite.

## Réglages
- Nombre de fois : joue le son entier de 1 à 1000 fois.
- Durée : le répète pendant ce nombre de secondes, jusqu'à 3600. La dernière répétition est coupée là où la durée s'arrête.

Les répétitions s'enchaînent sans pause. Si vous entendez un clic au raccord, coupez le son à un endroit silencieux avec une Découpe avant ce nœud.

Le son à répéter est calculé à l'avance : après un changement avant ce nœud, patientez tant que « Calcul… » est affiché. Les vues placées avant ce nœud n'affichent pas de position de lecture.

## Exemples
- Batterie > Découpe > Boucle (8 fois) > Sortie : toute une partie à partir d'une mesure.
- Musique > Boucle (durée de la vidéo) > Fondu > Mélangeur : une musique de fond aussi longue qu'il faut.
