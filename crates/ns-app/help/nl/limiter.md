Houdt het geluid onder een plafond, wat er ook binnenkomt, zodat het nooit overstuurt.

## In- en uitgangen
- in: het geluid.
- uit: het resultaat, op hetzelfde moment en even lang. Beide kanten worden samen verzacht.

## Instellingen
- Plafond: -24 tot 0 dB, het niveau dat nooit wordt overschreden.
- Hersteltijd: 1 tot 1000 ms, hoe snel het niveau na een piek terugkomt. Kort klinkt luider, maar kan lage tonen vervormen; lang is zachter.
- Ware piek: houdt ook tegen wat tussen de samples zit, dat spelers en gecomprimeerde formaten naar boven halen. Het plafond is dan in dBTP, de waarde die platforms vragen. Aan voor een nieuw knooppunt; projecten van voor versie 0.9 laten het uit en behouden hun geluid.

Hij luistert 5 ms vooruit: het niveau is al lager als een piek komt. Wat onder het plafond blijft, verandert niet.

Zet hem als laatste, vlak voor de Uitgang. Een geluid dat veel luider is dan het plafond verliest zijn reliëf: verzacht het eerst met een Versterking en houd de limiter voor de pieken.

Laat het plafond op -1 dB of lager bij het exporteren naar MP3, AAC, Ogg of Opus: die formaten kunnen iets luider uitkomen dan wat ze kregen.

## Voorbeeld
Mixer > Limiter (-1 dB) > Uitgang.
