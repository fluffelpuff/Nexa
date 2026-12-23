# Nexa-Logo

Das Zeichen ist ein „N“ aus vier verbundenen Knoten (Nexus: Verbindung, Knotenpunkt). Daneben steht die Wortmarke „nexa“ aus gleich starken Linien, deren „x“ den Farbverlauf des Zeichens trägt.

## Dateien

| Datei | Zweck |
|---|---|
| `nexa-logo-light.svg` | Zeichen und Wortmarke für hellen Hintergrund |
| `nexa-logo-dark.svg` | Zeichen und Wortmarke für dunklen Hintergrund |
| `nexa-mark-light.svg` | nur das Zeichen, für hellen Hintergrund |
| `nexa-mark-dark.svg` | nur das Zeichen, für dunklen Hintergrund |
| `nexa-icon.svg` | quadratisches App-Icon mit eigener Fläche (GitHub, Installer), auf jedem Hintergrund nutzbar |
| `nexa-icon-512.png` | das Icon als PNG mit 512 × 512 Pixeln, etwa als GitHub-Avatar |
| `favicon.svg` | Icon mit kräftigeren Linien für 16 und 32 Pixel |
| `nexa.ico` | Windows-Icon (16 bis 256 Pixel), das `package.sh` dem MSI-Installer mitgibt („Apps & Features“) |
| `nexa-installer-light.tiff`, `nexa-installer-dark.tiff` | Hintergrund unten links im macOS-Installer, für helles und dunkles Erscheinungsbild, in einfacher und doppelter Auflösung |

## Farben

| Name | Wert | Verwendung |
|---|---|---|
| Türkis | `#14C8B4` | Anfang des Verlaufs (unten links) |
| Violett | `#7B5CFF` | Ende des Verlaufs (oben rechts) |
| Indigo | `#15172E` | Fläche des Icons, Schrift auf hellem Hintergrund |
| Weiß | `#F4F5FF` | Knoten im Icon, Schrift auf dunklem Hintergrund |

Die SVGs enthalten keine Schriftarten: Alle Buchstaben sind Pfade, sie sehen also überall gleich aus.

## Abgeleitete Dateien neu erzeugen

`nexa-icon-512.png`, `nexa.ico` und die beiden TIFFs sind aus den SVGs erzeugt (mit `rsvg-convert` und `tiffutil`). Wer die SVGs ändert, erzeugt sie neu:

```bash
rsvg-convert -w 512 -h 512 nexa-icon.svg -o nexa-icon-512.png
```

Für `nexa.ico` werden `favicon.svg` mit 16, 24, 32 und 48 Pixeln und `nexa-icon.svg` mit 64, 128 und 256 Pixeln als PNG gerendert und als PNG-Einträge in eine ICO-Datei gelegt. Für die TIFFs wird `nexa-mark-light.svg` beziehungsweise `nexa-mark-dark.svg` mit 96 Pixeln auf eine durchsichtige Fläche von 144 × 144 Pixeln gesetzt (24 Pixel Rand), dasselbe in doppelter Größe, und beides mit `tiffutil -cathidpicheck` zusammengefügt.
