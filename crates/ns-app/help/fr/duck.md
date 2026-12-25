Baisse la musique quand quelqu'un parle, puis la remonte.

## Entrées et sorties
- musique : le son à baisser.
- voix : le son qu'il écoute. Elle n'est pas dans le résultat.
- sortie : la musique seule, baissée sous la voix et de même durée.

Reliez aussi la voix à un Mélangeur, avec la musique qui sort de ce nœud.

## Réglages
- Seuil : de -80 à 0 dB, le niveau de la voix à partir duquel la musique baisse.
- Réduction : de 0 à 80 dB, de combien la musique baisse.
- Attaque : de 0,1 à 200 ms, le temps qu'elle met à baisser. Jusqu'à 100 ms, elle commence assez tôt pour être déjà basse quand la voix arrive.
- Maintien : de 10 à 2000 ms, le temps où la musique reste basse après la voix. Plus long, elle ne remonte pas entre deux phrases.
- Relâchement : de 0,1 à 2000 ms, le temps qu'elle met à remonter.

Si la musique baisse quand personne ne parle, montez le seuil, ou placez d'abord un Noise gate sur la voix.

## Exemple
Fichier audio d'une voix > entrée voix du Ducking et Mélangeur. Fichier audio d'une musique > entrée musique du Ducking > Mélangeur > Sortie.
