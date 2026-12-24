Amène un son entier au niveau choisi, avec un seul gain du début à la fin.

## Entrées et sorties
- entrée : le son.
- sortie : le même son, plus fort ou plus faible.

## Réglages
- Crête : de -24 à 0 dB, le niveau du plus haut échantillon. Simple et sûr, mais deux sons de même crête peuvent sembler de volume très différent.
- Volume perçu : de -40 à -5 LUFS, la force à laquelle le son est ressenti. Les silences ne comptent pas. -14 LUFS est courant sur les plateformes en ligne, -23 LUFS à la télévision en Europe.

Le nœud affiche le gain appliqué. En volume perçu, ce gain ne fait jamais dépasser 0 dB aux crêtes : « Limité par les crêtes » s'affiche alors. Placez un Compresseur ou un Limiteur avant ce nœud pour aller plus loin.

Le son entier est calculé à l'avance : après un changement, patientez tant que « Calcul… » est affiché. Le résultat précédent reste audible en attendant. Un silence reste un silence et, en volume perçu, un son trop faible pour être mesuré ne change pas.

## Exemples
- Plusieurs voix, chacune à travers une Normalisation (volume perçu, -16 LUFS), puis une Concaténation : elles semblent toutes aussi fortes.
- Mélangeur > Normalisation (crête, -1 dB) > Sortie : aussi fort que possible sans écrêter.
