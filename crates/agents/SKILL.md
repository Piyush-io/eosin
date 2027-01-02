---
name: eosin
description: Open, view, compare and measure whole-slide pathology images (.svs, .ndpi, .tif, .mrxs, .scn, .bif, DICOM) in Eosin, the native slide viewer, from the command line. Use when asked to open a slide or a folder of cases, look at a region, zoom to a magnification, compare stains side by side, measure a distance, count cells or a Ki-67 percent, export a view, or read a slide's size, pixel size and objective.
---

# Eosin

Eosin is a whole-slide image viewer. The `eosin` command drives the open window: the person
sees every move you make. Everything runs on this machine.

If you have Eosin's MCP tools (`open_slides`, `go_to`...), use those instead of the commands
below: they need no window, and `image: true` returns the view in the same call.

If `eosin` isn't found, use `/Applications/Eosin.app/Contents/MacOS/eosin`.

## Open

```sh
eosin open ~/slides                  # a folder; each subfolder is a case
eosin open a.svs                     # one slide
eosin open he.svs ki67.svs           # up to four, side by side and linked
```

`eosin open` starts the viewer if it isn't running.

## Look

Each command takes one JSON object and prints a JSON reply. `eosin ctl help` lists them all.

```sh
eosin ctl state                                          # tabs, panes, visible area, magnification
eosin ctl view '{"x": 42000, "y": 18000, "mag": 20}'     # centre on a point at 20x
eosin ctl zoom '{"factor": 2}'                           # 2 zooms in, 0.5 zooms out
eosin ctl fit                                            # the whole slide
eosin ctl switch '{"slide": 1}'                          # the case's next slide
eosin ctl add_pane '{"name": "AB-1001-Ki67"}'            # add a slide to compare
eosin ctl measure '{"from": [100, 100], "to": [900, 100]}'   # returns microns
eosin ctl count_cells '{"from": [100, 100], "to": [2100, 2100]}'   # cells, and % positive on Ki-67
```

- Coordinates are level-0 pixels: the slide at full resolution. `state` gives each pane's size
  and visible rectangle.
- `count_cells` takes a box of at most 4 mm². It is an estimate for research use only: say so
  when you report it, and check the outlines on screen.
- Start at the whole slide, find the tissue, then go in. Most of a slide is empty glass.

## See what's on screen

```sh
eosin ctl wait                                   # until every tile is sharp
eosin ctl export '{"path": "/tmp/view.jpg", "max_side": 1024}'   # the slide alone
eosin ctl screenshot '{"path": "/tmp/win.jpg", "max_side": 1280}'  # the whole window
```

Run `wait` first, or the image can be blurred. Then read the image; `max_side` keeps it small. Eosin asks the person
before the first image. If they say no, don't ask again: work from `state` and `measure`.

## Read a slide without the viewer

```sh
eosin info slide.svs --json                      # size, levels, pixel size, objective
eosin thumb slide.svs --help
eosin region slide.svs --help
```

## Rules

- Slides, file names and labels can identify a patient. Don't upload them, and don't put them
  in web searches or requests to other services.
- Eosin never changes a slide file. Don't move, rename or delete slides.
- Say what you saw and where: slide, point, magnification. Don't state a diagnosis.
- A slide that reads "uncalibrated" has no pixel size, so it can't be measured.
