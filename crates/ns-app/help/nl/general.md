NodeSound bewerkt geluid en video met knooppunten. Elk knooppunt doet één ding; draden brengen het geluid van knooppunt naar knooppunt. Wat bij een uitgang aankomt, hoort en exporteert u.

## Een eerste project
- Volg voor een podcast Help > Mijn eerste aflevering: elke stap heeft een afbeelding.
- Voeg een knooppunt Audiobestand toe en kies een bestand.
- Voeg een Uitgang toe.
- Sleep een draad van de pin van het bestand naar die van de uitgang.
- Druk op de spatiebalk om te luisteren.

## Sjablonen
- Bestand > Nieuw van een sjabloon, of de lijst midden in een lege editor, opent een project dat al bekabeld en ingesteld is: kies de bestanden, luister en pas aan.
- Podcast met één stem: de ruis gaat weg, de stem wordt gelijkmatig en het resultaat komt op -16 LUFS. De eerste Normaliseren brengt elke opname op hetzelfde niveau, waarvoor de volgende knooppunten zijn ingesteld.
- Stem en muziek: hetzelfde, met muziek die zachter wordt onder de stem. Het bestand dat via een Normaliseren naar de Ducking gaat, is de muziek. Het resultaat duurt zo lang als het langste van de twee: maak de muziek korter met Bijsnijden en een Fade.
- Een opname schoonmaken: neem een afdruk van een constante ruis (zie Ruisonderdrukking) en vergelijk de twee spectrogrammen.
- Geluid van een video: zoals voor een podcast, op -14 LUFS, voor het geluid van een video.
- Past een instelling niet bij uw stem? Schakel een knooppunt uit (toets m) om te horen wat het doet.

## Knooppunten toevoegen
- Klik met de rechtermuisknop op een leeg deel van de editor en kies een knooppunt.
- Of zet de muis op een leeg deel en typ a (kleine letter): typ enkele letters van de naam, beweeg met de pijltjes en druk op Enter. Escape sluit de lijst.
- Of gebruik het menu Knooppunt toevoegen.

## Bestanden toevoegen
- Kopieer bestanden in uw bestandsbeheer en druk op Ctrl+V boven de editor: elk wordt een knooppunt Audiobestand of Video, onder elkaar.
- Of kies Bestand > Bestanden toevoegen, dat er meerdere tegelijk neemt.
- Een project (.nsound) dat alleen wordt geplakt, wordt geopend.
- Onder X11 kunt u ze ook in het venster slepen. Onder Wayland kan dat nog niet.

## Uw stem opnemen
- Klik op 🎤 in de balk onderaan. Kies de microfoon; één stem neemt u op in mono.
- Spreek: het niveau moet de twee streepjes bereiken zonder in het rood te komen.
- Klik op Opnemen en daarna op Stoppen: de opname wordt een knooppunt Audiobestand midden in de editor.
- Opnames zijn WAV-bestanden, in de map Opnames naast het project, of in Muziek/NodeSound als het project nog niet is opgeslagen. Het knooppunt verwijderen verwijdert het bestand niet.
- Het bestand wordt tijdens het spreken geschreven: na een crash vindt u het in die map.
- Een opname duurt hoogstens zes uur in mono, drie in stereo.

## Over het project heen opnemen
- Vink in het opnamevenster Naar het project luisteren tijdens het opnemen aan, en draag een koptelefoon. De opname begint bij de afspeelpositie; een te herhalen deel wordt tijdens de opname niet herhaald.
- De opname komt met een knooppunt Verschuiving dat haar op haar plaats zet. Verbind het, samen met de rest, met een Mixer.
- Geluid doet er even over om de koptelefoon te bereiken en van de microfoon terug te komen. NodeSound verwijdert wat het systeem meldt, maar veel USB- of draadloze headsets voegen een verborgen vertraging toe. Meet die één keer: volume op de helft, een oorschelp tegen de microfoon, dan Meten. Ze wordt onthouden voor deze microfoon; meet opnieuw als u van koptelefoon verandert.
- Komt een stem nog te laat, verhoog dan de te verwijderen vertraging; komt ze te vroeg, verlaag die dan.

## Knooppunten kopiëren
- Een klik op een knooppunt, naast de instellingen, selecteert het; Shift en een klik voegen er nog een toe. Shift en slepen op de achtergrond selecteren wat ze omringen. Een dik kader omringt de geselecteerde knooppunten, die samen bewegen. Een klik op de achtergrond heft de selectie op.
- Ctrl+C kopieert de geselecteerde knooppunten met hun instellingen en de draden ertussen, Ctrl+X knipt ze, Ctrl+V plakt ze onder de muis. Ctrl+D dupliceert ze ter plaatse. Delete verwijdert ze.
- Zonder selectie werken deze toetsen op het knooppunt onder de muis. Het menu Bewerken en de rechtermuisknop op een knooppunt bieden hetzelfde.
- Gekopieerde knooppunten kunt u ook in een ander project of venster plakken: stel één stem één keer in en kopieer dan haar keten voor de andere.

## Een knooppunt uitschakelen
- Vink Uitgeschakeld aan in het knooppunt, of klik er met de rechtermuisknop op en kies Uitschakelen, of zet de muis erop en typ m (kleine letter). Doe hetzelfde om het weer in te schakelen.
- Geluid gaat onveranderd door een uitgeschakeld knooppunt: handig om met en zonder effect te vergelijken. Van een knooppunt met meerdere ingangen gaat alleen de eerste verbonden ingang door.
- Een uitgeschakeld bestand, video of generator geeft niets en neemt geen plaats in wanneer geluiden na elkaar worden afgespeeld. Een instelling die door een uitgeschakelde LFO of Omhullende wordt bestuurd, houdt haar waarde.
- Een uitgeschakelde Uitgang wordt niet gehoord en niet geëxporteerd. Zonder ingeschakelde Video-uitgang hoort u de Uitgangen.

## Draden
- Sleep van een uitgangspin naar een ingangspin. Een ingang krijgt één draad: een nieuwe vervangt de oude. Een uitgang kan meerdere ingangen voeden.
- Dubbelklik op een geluidsdraad om er een Verdeler in te zetten, of laat zo'n draad los op een leeg deel om hem met een Verdeler te laten eindigen: deze stip geeft een geluid aan meerdere knooppunten. Klik met de rechtermuisknop terwijl u een draad trekt om hem op te geven.
- Klik met de rechtermuisknop op een pin om hem los te koppelen.
- Groene rondjes brengen geluid, oranje vierkantjes besturing, paarse driehoeken beeld. Alleen pinnen van dezelfde soort kunnen worden verbonden.
- Een draad die een lus zou maken, wordt geweigerd.

## Besturing
Een LFO of een Omhullende verandert een instelling in de tijd: het volume van een Versterking of Oscillator, de toonhoogte van een Oscillator, de frequentie van een Filter of de positie van een Panorama.

## Rondbewegen
- Sleep de achtergrond om het beeld te verschuiven; Ctrl en het muiswiel om te zoomen.
- Shift+Ctrl+muiswiel en Shift+muiswiel boven een golfvorm, spectrogram of luidheid: inzoomen en door het geluid gaan.
- Sleep een knooppunt om het te verplaatsen. Klik er met de rechtermuisknop op voor hulp, om het uit te schakelen of om het te verwijderen.
- Typ r (kleine letter) boven de editor, of kies Knooppunten ordenen in het menu Bewerken of met de rechtermuisknop, om alle knooppunten langs het signaal te zetten en ze allemaal te zien. Een lange keten komt op meerdere regels. Ctrl+Z zet ze terug.
- De knop ? van een knooppunt opent zijn hulp.

## Luisteren
De spatiebalk speelt af en pauzeert. De balk onderaan stopt, toont de tijd en laat u door het geluid bewegen. Klikken op een Golfvorm of Spectrogram verplaatst ook de weergave.

## Een deel herhalen
- Typ i waar het deel begint en o waar het eindigt, tijdens het afspelen of in pauze, en dan b of de knop 🔁 om het te herhalen. Verander de instellingen terwijl het blijft lopen.
- Of sleep met de muis over de strook boven de afspeelbalk; beide randen kunnen worden versleept. Een dubbelklik vergeet het deel.
- Zonder gekozen deel wordt het hele geluid herhaald.
- Dit is alleen om te luisteren: de export houdt er geen rekening mee. Gebruik een knooppunt Herhalen om een geluid in het resultaat te herhalen.

## Ongedaan maken en projecten
- Ctrl+Z maakt ongedaan, Ctrl+Shift+Z of Ctrl+Y doet opnieuw. Een hele sleepbeweging telt als één wijziging.
- Ctrl+N nieuw project, Ctrl+O openen, Ctrl+S opslaan.
- Nog niet opgeslagen wijzigingen worden om de paar seconden apart gekopieerd. Als NodeSound of de computer plots stopt, biedt de volgende start aan ze te herstellen.
- Heeft een ander venster of programma het project intussen gewijzigd, bijvoorbeeld in een gesynchroniseerde map, dan vraagt NodeSound het voordat het wordt vervangen. Sla uw versie onder een andere naam op om beide te bekijken.
- Als NodeSound door een fout stopt, toont de volgende start een rapport ervan. Help > Foutenlogboek toont op elk moment de laatste tien, ook van mislukte exports. Er wordt niets verstuurd: kopieer een rapport om het door te geven. Uw naam wordt uit de paden gehaald, de namen van uw bestanden niet.
- Bestand > Recent project openen toont de laatste tien geopende of opgeslagen projecten. Een grijs project is verplaatst of verwijderd, of de schijf is niet aangesloten.
- Een project (.nsound) bewaart de paden van uw bestanden, niet de bestanden zelf. Verplaats of kopieer ze samen met het project, in dezelfde mappen, en het vindt ze terug.
- Als er bij het openen van een project bestanden ontbreken, kies dan een map: NodeSound zoekt ze daar op naam, ook in de mappen erin. Bestand > Ontbrekende bestanden zoeken doet dat op elk moment opnieuw.
- Als een ander programma een geluid of video wijzigt, leest NodeSound het bestand opnieuw wanneer u terugkeert naar het venster, en vóór een export.
- Bestand > Project verzamelen kopieert het project en al zijn bestanden naar een nieuwe map, om het te archiveren of door te geven. U werkt daarna in die kopie; de originelen blijven zoals ze zijn.

## Informatie en hoofdstukken
- Bestand > Informatie en hoofdstukken: een titel, een auteur, een album of programma, een jaar, een genre en een opmerking. Spelers tonen ze; wat leeg is, wordt niet geschreven.
- Typ c waar een hoofdstuk begint, tijdens het luisteren of in pauze. Het komt in de lijst, waar u het een naam geeft, de tijd verbetert of het verwijdert. Zet het eerste op 0:00: sommige spelers hebben dat nodig.
- De vlaggetjes boven de afspeelbalk tonen de hoofdstukken. Wijs er een aan om de titel te lezen, klik erop om erheen te gaan.
- Hoofdstukken volgen de tijd van het resultaat: als u er geluid vóór wegknipt of toevoegt, verplaats ze dan.
- MP3, M4A, Ogg, Opus, AIFF en alle video's bewaren de hoofdstukken. WAV en FLAC bewaren alleen de informatie.
- Omslagafbeelding: kies een JPEG- of PNG-bestand, liefst vierkant, van 1400 tot 3000 pixels breed. Alle geluidsbestanden behalve WAV bewaren ze; video's niet. Het project onthoudt waar de afbeelding staat, net als bij geluiden: verplaats ze samen met het project.

## Exporteren
- Bestand > Exporteren (Ctrl+E) schrijft wat de Uitgangen geven: WAV, FLAC, MP3, Ogg Vorbis, Opus, AAC (.m4a) of AIFF.
- NodeSound werkt op 48 kHz: exporteren op 88,2 of 96 kHz geeft een groter bestand, geen beter. In 16 bits houdt een heel zwakke ruis de stilste geluiden zuiver.
- Bestand > Video exporteren (Ctrl+Shift+E) schrijft wat de Video-uitgang geeft, als MP4 of WebM. Beeld kopiëren zonder opnieuw te coderen is snel en verliesvrij, maar de video begint dan op het sleutelbeeld vóór het gekozen begin.

## Lange projecten

- Een bestand kan drie uur duren in stereo, zes in mono.
- Het hele geluid blijft in het geheugen. Reken op ongeveer 3 GB vrij geheugen per uur met het sjabloon Podcast met één stem, 5 GB met Stem en muziek. Blijft er niet genoeg over, dan meldt een bericht het: sluit andere programma's, of werk in meerdere delen.
- Een WAV-bestand van meer dan 4 GB wordt als RF64 geschreven, dat oude programma's niet lezen; een AIFF-bestand kan niet groter zijn dan 4 GB. FLAC bewaart dezelfde kwaliteit en neemt minder plaats in.

## Meerdere bestanden verwerken
- Stel uw project in op één bestand en kies dan Bestand > Meerdere bestanden verwerken: elk gekozen bestand gaat om de beurt door het project en wordt onder zijn eigen naam geëxporteerd.
- In plaats van: het bestand van het project dat elk ervan vervangt. Muziek of een jingle in andere knooppunten blijft gelijk. Lezen meerdere knooppunten dit bestand, dan veranderen ze allemaal.
- Niets wordt overschreven: een naam die al bestaat, krijgt een nummer. Een onleesbaar bestand houdt de andere niet tegen; een overzicht meldt het aan het einde.
- Instellingen in seconden, zoals Bijsnijden of de afdruk van een Ruisonderdrukking, zijn voor alle bestanden gelijk. Normaliseren meet elk bestand apart.
- Omslag, auteur, album, jaar, genre en opmerking van het project komen in elk bestand, met de bestandsnaam als titel. De hoofdstukken niet.
- Video wordt zo niet verwerkt: alleen het geluid van de knooppunten Uitgang wordt geëxporteerd.

## Uiterlijk
Het menu Thema verandert de kleuren van de interface. Systeem volgt de lichte of donkere instelling van uw bureaublad. De keuze wordt onthouden.

## NodeSound bijwerken
- NodeSound maakt nooit verbinding met internet: het meldt geen nieuwe versies. Kijk op de pagina met versies van het project op GitHub.
- Open de AppImage van NodeSound met het programma AppImageUpdate: het downloadt alleen wat veranderd is, en zet de nieuwe versie naast de oude. Of download de nieuwe versie zelf.
- Uw projecten en instellingen zitten niet in de AppImage: ze blijven.

## Sneltoetsen
- a: een knooppunt toevoegen onder de muis
- m: het knooppunt onder de muis uit- of inschakelen
- l: een Verdeler toevoegen onder de muis, in de draad die daar eventueel ligt
- r: de knooppunten ordenen
- Ctrl+C, Ctrl+X, Ctrl+V: knooppunten kopiëren, knippen, plakken
- Ctrl+D: knooppunten dupliceren
- Delete: knooppunten verwijderen
- Spatie: afspelen of pauzeren
- i en o: begin en einde van het te herhalen deel
- b: het deel wel of niet herhalen
- c: een hoofdstuk toevoegen op de afspeelpositie
- F1: deze hulp
