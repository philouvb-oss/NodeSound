Baisse ce qui est faible, comme le souffle et les bruits de fond entre les phrases.

## Entrées et sorties
- entrée : le son.
- sortie : le résultat, au même moment et de même durée. Les deux côtés sont baissés ensemble.

## Réglages
- Seuil : de -80 à 0 dB, le niveau à partir duquel il s'ouvre et laisse passer le son. Il se referme 6 dB plus bas, pour ne pas hésiter.
- Réduction : de 0 à 80 dB, de combien il baisse le son une fois fermé. À 80 dB, c'est pratiquement le silence.
- Attaque : de 0,1 à 200 ms, le temps qu'il met à s'ouvrir.
- Maintien : de 10 à 2000 ms, le temps où il reste ouvert une fois le son trop faible. Plus long, il ne se ferme pas entre deux mots.
- Relâchement : de 0,1 à 2000 ms, le temps qu'il met à se fermer.

Il écoute 5 ms à l'avance : avec une attaque de 5 ms ou moins, le début des mots est entier.

Pour le régler, montez le seuil jusqu'à ce que le bruit baisse entre les phrases, puis redescendez un peu si la fin des mots est coupée. Sur une voix, environ 20 dB de réduction sonnent plus naturel que le silence.

Le bruit sous la voix reste : il n'agit que lorsque personne ne parle. Une Réduction de bruit placée avant s'en charge. Placez-le avant un Compresseur, qui remonterait le bruit.

## Exemple
Fichier audio d'une voix > Noise gate (seuil -45 dB, réduction 20 dB) > Compresseur > Sortie.
