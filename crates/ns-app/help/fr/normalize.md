Amène un son entier au niveau choisi, avec un seul gain du début à la fin.

## Entrées et sorties
- entrée : le son.
- sortie : le même son, plus fort ou plus faible.

## Réglages
- Podcast, Web, TV : règlent le volume habituellement demandé, -16, -14 ou -23 LUFS, avec une crête vraie à -1 dBTP au plus. Vérifiez ce que demande votre plateforme.
- Crête : de -24 à 0 dB, le niveau du plus haut échantillon. Simple et sûr, mais deux sons de même crête peuvent sembler de volume très différent.
- Volume perçu : de -40 à -5 LUFS, la force à laquelle le son est ressenti. Les silences ne comptent pas. -14 LUFS est courant sur les plateformes en ligne, -23 LUFS à la télévision en Europe.
- Retenir les crêtes : en volume perçu, un limiteur baisse les crêtes pour atteindre le volume sans dépasser cette crête vraie. Le nœud affiche de combien la plus haute a été baissée : au-delà de 6 dB environ, écoutez le résultat, et placez un Compresseur avant s'il semble écrasé. Décoché dans les projets d'avant la version 0.9, qui gardent leur son.

Le nœud affiche le gain appliqué. En volume perçu sans retenir les crêtes, ce gain ne leur fait jamais dépasser 0 dB. « Limité par les crêtes » s'affiche quand le volume n'est pas atteint. Placez un Compresseur avant ce nœud pour aller plus loin.

Le son entier est calculé à l'avance : après un changement, patientez tant que « Calcul… » est affiché. Le résultat précédent reste audible en attendant. Un silence reste un silence et, en volume perçu, un son trop faible pour être mesuré ne change pas.

## Exemples
- Plusieurs voix, chacune à travers une Normalisation (volume perçu, -16 LUFS), puis une Concaténation : elles semblent toutes aussi fortes.
- Mélangeur > Normalisation (crête, -1 dB) > Sortie : aussi fort que possible sans écrêter.
- Mélangeur > Normalisation (Podcast) > Volume perçu > Sortie : un épisode prêt à publier. Rien ne doit changer le niveau après elle.
