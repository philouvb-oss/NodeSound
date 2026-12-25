Garde le son sous un plafond, quoi qu'il reçoive, pour qu'il n'écrête jamais.

## Entrées et sorties
- entrée : le son.
- sortie : le résultat, au même moment et de même durée. Les deux côtés sont baissés ensemble.

## Réglages
- Plafond : de -24 à 0 dB, le niveau jamais dépassé.
- Relâchement : de 1 à 1000 ms, la vitesse à laquelle le niveau revient après une crête. Court, le son est plus fort mais les graves peuvent saturer ; long, c'est plus doux.
- Crête vraie : retient aussi ce qui dépasse entre les échantillons, que les lecteurs et les formats compressés font ressortir. Le plafond est alors en dBTP, la valeur que demandent les plateformes. Coché pour un nouveau nœud ; décoché dans les projets d'avant la version 0.9, qui gardent leur son.

Il écoute 5 ms à l'avance : le niveau est déjà baissé quand une crête arrive. Ce qui reste sous le plafond n'est pas changé.

Placez-le en dernier, juste avant la Sortie. Un son bien plus fort que le plafond perd son relief : baissez-le d'abord avec un Gain, et gardez le limiteur pour les crêtes.

Laissez le plafond à -1 dB ou moins pour exporter en MP3, AAC, Ogg ou Opus : ces formats peuvent ressortir un peu plus fort que ce qu'ils ont reçu.

## Exemple
Mélangeur > Limiteur (-1 dB) > Sortie.
