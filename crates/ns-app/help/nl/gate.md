Verzacht wat stil is, zoals adem en achtergrondgeluid tussen de zinnen.

## In- en uitgangen
- in: het geluid.
- uit: het resultaat, op hetzelfde moment en even lang. Beide kanten worden samen verzacht.

## Instellingen
- Drempel: -80 tot 0 dB, het niveau vanaf waar hij opengaat en het geluid doorlaat. Hij sluit pas 6 dB lager, zodat hij niet aarzelt.
- Verzwakking: 0 tot 80 dB, hoeveel hij het geluid verzacht als hij dicht is. Bij 80 dB is het praktisch stil.
- Aanzettijd: 0,1 tot 200 ms, de tijd die hij nodig heeft om open te gaan.
- Aanhoudtijd: 10 tot 2000 ms, hoe lang hij openblijft als het geluid te stil is. Langer, dan sluit hij niet tussen twee woorden.
- Hersteltijd: 0,1 tot 2000 ms, de tijd die hij nodig heeft om te sluiten.

Hij luistert 5 ms vooruit: met een aanzettijd van 5 ms of minder blijft het begin van de woorden heel.

Verhoog de drempel tot het geruis tussen de zinnen zachter wordt, en verlaag hem weer wat als het einde van woorden wegvalt. Bij een stem klinkt ongeveer 20 dB verzwakking natuurlijker dan stilte.

Het geruis onder de stem blijft: hij werkt alleen als niemand spreekt. Een Ruisonderdrukking ervoor zorgt daarvoor. Zet hem vóór een Compressor, die het geruis zou versterken.

## Voorbeeld
Audiobestand van een stem > Noise gate (drempel -45 dB, verzwakking 20 dB) > Compressor > Uitgang.
