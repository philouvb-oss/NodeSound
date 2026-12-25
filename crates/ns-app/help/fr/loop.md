Répète un son.

## Entrées et sorties
- entrée : le son.
- sortie : le son, plusieurs fois de suite.

## Réglages
- Nombre de fois : joue le son entier de 1 à 1000 fois.
- Durée : le répète pendant ce nombre de secondes, jusqu'à 3600. La dernière répétition est coupée là où la durée s'arrête.
- Fondu enchaîné : de 0 à 60 secondes, au plus la moitié du son. La fin baisse pendant que le début remonte : les répétitions se fondent, et chacune dure un peu moins. 0,01 s au départ, assez pour éviter un clic au raccord.

Les répétitions s'enchaînent sans pause. Pour un rythme, réglez le Fondu enchaîné à 0 si le morceau est coupé exactement sur la mesure : même un court fondu décale un peu chaque répétition. Pour une ambiance, comme la pluie ou une foule, essayez 1 seconde ou plus. Dans les projets d'avant la version 0.11, il est à 0.

Le son à répéter est calculé à l'avance : après un changement avant ce nœud, patientez tant que « Calcul… » est affiché. Les vues placées avant ce nœud n'affichent pas de position de lecture.

## Exemples
- Batterie > Découpe > Boucle (8 fois) > Sortie : toute une partie à partir d'une mesure.
- Musique > Boucle (durée de la vidéo) > Fondu > Mélangeur : une musique de fond aussi longue qu'il faut.
